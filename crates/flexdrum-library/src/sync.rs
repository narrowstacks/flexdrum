//! Keeping the library in step with the disk: scans that were added, renamed, moved or deleted
//! in the imported folders ([`Library::sync_paths`], which [`crate::watch`] calls), one missing
//! file that the user points at ([`Library::locate_file`]) and scans taken out of the library.
//!
//! A known file whose content changed is left alone: whether that is damage or an edit in
//! another program is for the archive check to say (`fixity.rs`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::import::{Outcome, hidden_name, is_scan_file, mtime_secs, repoint, walk};
use crate::{Error, Library, Result};

/// A new file is read once it was not written for this long: until then a copy may still run.
const SETTLE_SECS: i64 = 3;

/// The `meta` key of the files that the folder watcher leaves out.
const LEFT_OUT_KEY: &str = "left_out";

/// What [`Library::sync_paths`] did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SyncReport {
    /// New scans.
    pub added: Vec<i64>,
    /// (old path, new path) of each file that was renamed or moved.
    pub relinked: Vec<(PathBuf, PathBuf)>,
    /// Files that are gone now, and files that are back.
    pub gone: usize,
    pub back: usize,
    /// New files that cannot be read yet (being written, or locked): to try again later.
    pub busy: Vec<PathBuf>,
}

impl SyncReport {
    /// The library shows something else than before.
    pub fn changed(&self) -> bool {
        !self.added.is_empty() || !self.relinked.is_empty() || self.gone + self.back > 0
    }
}

/// What [`Library::locate_file`] found.
#[derive(Clone, Debug, PartialEq)]
pub enum Located {
    /// The file, and other missing files that were found with it: (old path, new path) each.
    Found(Vec<(PathBuf, PathBuf)>),
    /// The file holds another picture.
    Different,
    /// The file already belongs to another scan of the library.
    Taken,
}

/// A file in an imported folder that is not to be added: the user removed its scan, it is a
/// copy of a scan the library has, or it cannot be read.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct LeftOut {
    path: String,
    size: i64,
    mtime: i64,
    /// Set when the user removed the scan: it then stays out also after a move or a new save.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    removed: Option<Removed>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Removed {
    content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scan_data: Option<String>,
}

struct Known {
    id: i64,
    path: PathBuf,
    missing: bool,
}

fn is_3f(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("fff") || e.eq_ignore_ascii_case("3f"))
}

fn read_left_out(db: &Connection) -> Result<Vec<LeftOut>> {
    let json: Option<String> = db
        .query_row(
            "SELECT value FROM meta WHERE key = ?1",
            [LEFT_OUT_KEY],
            |r| r.get(0),
        )
        .optional()?;
    Ok(json
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default())
}

fn write_left_out(db: &Connection, all: &[LeftOut]) -> Result<()> {
    let json = serde_json::to_string(all).map_err(|e| Error::Other(e.to_string()))?;
    db.execute(
        "INSERT INTO meta(key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![LEFT_OUT_KEY, json],
    )?;
    Ok(())
}

/// The file at `path` with this content is in the library (again).
pub(crate) fn forget_left_out(db: &Connection, path: &Path, content: &str) -> Result<()> {
    let mut all = read_left_out(db)?;
    let n = all.len();
    let path = path.to_string_lossy();
    all.retain(|l| l.path != path && l.removed.as_ref().is_none_or(|r| r.content != content));
    if all.len() != n {
        write_left_out(db, &all)?;
    }
    Ok(())
}

/// `path` is in one of `folders`, and in no hidden folder of it.
fn followed(path: &Path, folders: &[PathBuf]) -> bool {
    folders.iter().any(|f| {
        path.strip_prefix(f)
            .is_ok_and(|rel| !rel.iter().any(hidden_name))
    })
}

/// Where the folder `root` is now, when `old` in it was found at `new`: renamed in its place, or
/// moved with its name. A single file that left its folder says nothing about the folder.
fn folder_after_move(root: &Path, old: &Path, new: &Path) -> Option<PathBuf> {
    let rel = old.strip_prefix(root).ok()?;
    if !new.ends_with(rel) {
        return None;
    }
    let now = new.ancestors().nth(rel.iter().count())?;
    (now != root && (now.parent() == root.parent() || now.file_name() == root.file_name()))
        .then(|| now.to_path_buf())
}

/// The folders above `folder`, which are gone too, were moved or deleted (#907), and it is not
/// their disk that is away: that can leave its mount point as an empty folder.
fn went_with_its_parent(folder: &Path) -> bool {
    let above = folder.ancestors().skip(1).find(|d| d.is_dir());
    let empty = |d: &Path| std::fs::read_dir(d).is_ok_and(|mut e| e.next().is_none());
    crate::import::disk_is_there(folder) && above.is_some_and(|d| !empty(d))
}

/// Where the files that were next to the missing `old` may be, now that it was found at `new`:
/// `other` with the part of the path that changed replaced.
fn same_move(old: &Path, new: &Path, other: &Path) -> Option<PathBuf> {
    let same = (old.iter().rev().zip(new.iter().rev()))
        .take_while(|(a, b)| a == b)
        .count();
    let from = old.ancestors().nth(same)?;
    let to = new.ancestors().nth(same)?;
    Some(to.join(other.strip_prefix(from).ok()?))
}

impl Library {
    /// Brings the library in step with `paths`: files or folders in the imported folders that
    /// changed, or are gone. Marks files that are gone, finds renamed and moved ones again, and
    /// adds new 3F files. New TIFF files are not added, because exports are TIFF files too;
    /// an import adds them. Blocks while an import runs.
    pub fn sync_paths(&self, paths: &[PathBuf], now: i64) -> Result<SyncReport> {
        let _reading = self.reading();
        let folders = self.folders();
        let paths: HashSet<&Path> = (paths.iter().map(PathBuf::as_path))
            .filter(|p| followed(p, &folders))
            .collect();
        let mut rep = SyncReport::default();
        if paths.is_empty() {
            return Ok(rep);
        }
        let known = self.known_files()?;
        self.sync_missing(&paths, &known, &mut rep)?;

        let mut on_disk = Vec::new();
        for p in &paths {
            if p.is_dir() {
                walk(p, 32, &mut on_disk);
            } else if is_scan_file(p) && p.is_file() {
                on_disk.push(p.to_path_buf());
            }
        }
        if rep.gone > 0 {
            // A copy that was left out is the scan now that the original is gone: a move
            // between two disks copies first and deletes later.
            let copies = self.left_out().into_iter().filter(|l| l.removed.is_none());
            on_disk.extend(
                copies
                    .map(|l| PathBuf::from(l.path))
                    .filter(|p| p.is_file()),
            );
        }
        on_disk.sort();
        on_disk.dedup();
        let backups = self.backup_folders();
        let have: HashSet<&Path> = known.iter().map(|k| k.path.as_path()).collect();
        on_disk
            .retain(|p| !have.contains(p.as_path()) && !backups.iter().any(|b| p.starts_with(b)));
        if on_disk.is_empty() {
            return Ok(rep);
        }
        self.follow_case(&mut on_disk, &known, now, &mut rep)?;
        let moved = self.match_missing(&on_disk, now)?.relinked;
        let found: HashSet<&PathBuf> = moved.iter().map(|(_, new)| new).collect();
        on_disk.retain(|p| is_3f(p) && !found.contains(p));
        rep.relinked.extend(moved);
        rep.gone = rep.gone.saturating_sub(rep.relinked.len());
        self.add_new(&on_disk, now, &mut rep)?;
        Ok(rep)
    }

    fn known_files(&self) -> Result<Vec<Known>> {
        let db = self.db();
        let mut st = db.prepare("SELECT id, path, missing FROM files")?;
        let rows = st.query_map([], |r| {
            Ok(Known {
                id: r.get(0)?,
                path: PathBuf::from(r.get::<_, String>(1)?),
                missing: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Marks the known files at or under `paths` that are gone or back.
    fn sync_missing(
        &self,
        paths: &HashSet<&Path>,
        known: &[Known],
        rep: &mut SyncReport,
    ) -> Result<()> {
        let mut changes = Vec::new();
        for k in known {
            if !k.path.ancestors().any(|a| paths.contains(a)) {
                continue;
            }
            let gone = !k.path.is_file();
            if gone != k.missing {
                changes.push((k.id, gone));
            }
        }
        let mut db = self.db();
        let tx = db.transaction()?;
        for &(id, gone) in &changes {
            tx.execute(
                "UPDATE files SET missing = ?2 WHERE id = ?1",
                params![id, gone],
            )?;
        }
        tx.commit()?;
        rep.gone = changes.iter().filter(|c| c.1).count();
        rep.back = changes.len() - rep.gone;
        Ok(())
    }

    /// Files renamed only in upper and lower case, on a disk that takes both for the same name:
    /// the old path still opens the file, so it does not count as missing.
    fn follow_case(
        &self,
        on_disk: &mut Vec<PathBuf>,
        known: &[Known],
        now: i64,
        rep: &mut SyncReport,
    ) -> Result<()> {
        let fold = |p: &Path| p.to_string_lossy().to_lowercase();
        let by_name: HashMap<String, &Known> = known.iter().map(|k| (fold(&k.path), k)).collect();
        let mut done = HashSet::new();
        for p in on_disk.iter() {
            let Some(k) = by_name.get(&fold(p)) else {
                continue;
            };
            let real = |p: &Path| crate::paths::try_canonical(p).ok();
            let Some(now_at) = real(&k.path) else {
                continue;
            };
            if now_at == k.path || Some(&now_at) != real(p).as_ref() {
                continue;
            }
            let Ok(meta) = std::fs::metadata(p) else {
                continue;
            };
            let mut db = self.db();
            let tx = db.transaction()?;
            repoint(&tx, k.id, p, mtime_secs(&meta), now)?;
            tx.commit()?;
            rep.relinked.push((k.path.clone(), p.clone()));
            done.insert(p.clone());
        }
        on_disk.retain(|p| !done.contains(p));
        Ok(())
    }

    /// Adds the 3F files `new`, which the library does not know.
    fn add_new(&self, new: &[PathBuf], now: i64, rep: &mut SyncReport) -> Result<()> {
        let left_out = self.left_out();
        let mut skipped = Vec::new();
        for (n, p) in new.iter().enumerate() {
            if self.import_waits() {
                rep.busy.extend_from_slice(&new[n..]);
                break;
            }
            let Ok(meta) = std::fs::metadata(p) else {
                continue;
            };
            let (size, mtime) = (meta.len() as i64, mtime_secs(&meta));
            let path = p.to_string_lossy();
            if left_out
                .iter()
                .any(|l| l.path == path && l.size == size && l.mtime == mtime)
            {
                continue;
            }
            // Reading a file that is only in the cloud would download it.
            if flexdrum_imaging::host::is_cloud_placeholder(&meta) {
                continue;
            }
            if (0..SETTLE_SECS).contains(&(crate::now() - mtime)) {
                rep.busy.push(p.clone());
                continue;
            }
            if self.is_export(&path)? {
                continue;
            }
            let hashes = match crate::fixity::hashes(p, meta.len(), None) {
                Ok(h) => h,
                Err(e) => {
                    log::info!("{} cannot be read yet: {e}", p.display());
                    rep.busy.push(p.clone());
                    continue;
                }
            };
            let after = std::fs::metadata(p).ok();
            if after.is_none_or(|m| m.len() as i64 != size || mtime_secs(&m) != mtime) {
                rep.busy.push(p.clone());
                continue;
            }
            let removed = left_out.iter().find_map(|l| {
                let r = l.removed.as_ref()?;
                let same = r.content == hashes.content
                    || (l.path == path && r.scan_data.is_some() && r.scan_data == hashes.scan_data);
                same.then(|| r.clone())
            });
            // No scan data: the file is not whole (a copy that was cut off) or not a 3F.
            let skip = removed.is_some()
                || hashes.scan_data.is_none()
                || self.has_content(&hashes.content)?;
            if !skip {
                match self.import_file(p, now, Some(&hashes)) {
                    Ok(Outcome::Added(id)) => {
                        rep.added.push(id);
                        continue;
                    }
                    Ok(Outcome::Relinked(id)) => {
                        // Moved, and saved by another program: found by its scan data. Its old
                        // path is not known here, and nothing open needs it.
                        log::info!("scan {id} found again at {}", p.display());
                        rep.back += 1;
                        continue;
                    }
                    Ok(Outcome::Updated(_) | Outcome::Unchanged(_)) => continue,
                    Err(e) => log::info!("{} not added to the library: {e}", p.display()),
                }
            }
            skipped.push(LeftOut {
                path: path.into_owned(),
                size,
                mtime,
                removed,
            });
        }
        if skipped.is_empty() {
            return Ok(());
        }
        let old: HashSet<&str> = (left_out.iter().filter(|l| l.removed.is_none()))
            .map(|l| l.path.as_str())
            .filter(|p| !Path::new(p).exists())
            .collect();
        // Added to the list as it is now: the user may have removed scans in the meantime.
        let mut db = self.db();
        let tx = db.transaction()?;
        let mut all = read_left_out(&tx)?;
        all.retain(|l| !old.contains(l.path.as_str()) && !skipped.iter().any(|s| s.path == l.path));
        all.append(&mut skipped);
        write_left_out(&tx, &all)?;
        tx.commit()?;
        Ok(())
    }

    /// Flexdrum wrote the file as an export (3F is an export format too).
    fn is_export(&self, path: &str) -> Result<bool> {
        Ok(self.db().query_row(
            "SELECT EXISTS(SELECT 1 FROM exports WHERE path = ?1)",
            [path],
            |r| r.get(0),
        )?)
    }

    /// A file of the library that is not missing has this content.
    fn has_content(&self, hash: &str) -> Result<bool> {
        Ok(self.db().query_row(
            "SELECT EXISTS(SELECT 1 FROM files WHERE content_hash = ?1 AND missing = 0)",
            [hash],
            |r| r.get(0),
        )?)
    }

    /// Keeps the file at `path` out of the library unless it is imported: Flexdrum wrote it from
    /// a scan that the library has. Does nothing for a file of the library.
    pub fn leave_out(&self, path: &Path) -> Result<()> {
        let path = crate::paths::canonical(path);
        if self.has_file(&path)? {
            return Ok(());
        }
        let meta = std::fs::metadata(&path)?;
        let out = LeftOut {
            path: path.to_string_lossy().into_owned(),
            size: meta.len() as i64,
            mtime: mtime_secs(&meta),
            removed: None,
        };
        let mut db = self.db();
        let tx = db.transaction()?;
        let mut all = read_left_out(&tx)?;
        all.retain(|l| l.path != out.path);
        all.push(out);
        write_left_out(&tx, &all)?;
        tx.commit()?;
        Ok(())
    }

    fn left_out(&self) -> Vec<LeftOut> {
        read_left_out(&self.db()).unwrap_or_default()
    }

    /// After files were found at new places: an imported folder that is gone because it was
    /// renamed or moved is followed at its new place.
    pub(crate) fn follow_folders(&self, moved: &[(PathBuf, PathBuf)]) -> Result<()> {
        if moved.is_empty() {
            return Ok(());
        }
        let mut all = self.folders();
        let before = all.clone();
        for f in &before {
            if f.is_dir() {
                continue;
            }
            let Some(to) = moved
                .iter()
                .find_map(|(old, new)| folder_after_move(f, old, new))
            else {
                continue;
            };
            // On a drive that is not connected the folder can come back.
            if f.parent().is_some_and(Path::is_dir) || went_with_its_parent(f) {
                all.retain(|d| d != f);
            }
            if !all.contains(&to) {
                all.push(to);
            }
        }
        if all != before {
            self.save_folders(&all)?;
        }
        Ok(())
    }

    /// The file of `scan` is at `path` now, as the user says. It must hold the same picture:
    /// the same file, or the same scan data with other settings. Other missing files that moved
    /// with it, or are next to it, are found too.
    pub fn locate_file(&self, scan: i64, path: &Path, now: i64) -> Result<Located> {
        let path = crate::paths::canonical(path);
        let row: (i64, String, String, Option<String>) = self.db().query_row(
            "SELECT f.id, f.path, f.content_hash, f.scan_data_hash
             FROM files f JOIN scans s ON s.file_id = f.id WHERE s.id = ?1",
            [scan],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        let (file, old, content, scan_data) = row;
        let old = PathBuf::from(old);
        if path != old && self.has_file(&path)? {
            return Ok(Located::Taken);
        }
        let meta = std::fs::metadata(&path)?;
        let h = crate::fixity::hashes(&path, meta.len(), None)?;
        let same_scan = scan_data.is_some() && scan_data == h.scan_data;
        if h.content != content && !same_scan {
            return Ok(Located::Different);
        }
        {
            let mut db = self.db();
            let tx = db.transaction()?;
            tx.execute(
                "UPDATE files SET size = ?2, content_hash = ?3, verified_at = ?5, fixity = 'ok',
                    scan_data_hash = COALESCE(?4, scan_data_hash) WHERE id = ?1",
                params![file, meta.len() as i64, h.content, h.scan_data, now],
            )?;
            repoint(&tx, file, &path, mtime_secs(&meta), now)?;
            tx.commit()?;
        }
        let mut found = vec![(old.clone(), path.clone())];
        self.verify()?;
        let mut near = Vec::new();
        if let Some(dir) = path.parent() {
            walk(dir, 0, &mut near);
        }
        for k in self.known_files()?.iter().filter(|k| k.missing) {
            near.extend(same_move(&old, &path, &k.path).filter(|p| p.is_file()));
        }
        near.sort();
        near.dedup();
        self.follow_folders(&found)?;
        found.extend(self.match_missing(&near, now)?.relinked);
        Ok(Located::Found(found))
    }

    /// Takes scans out of the library with their copies, history and thumbnails. The files
    /// stay, and the folder watcher does not add them again; an import or opening one does.
    pub fn remove_scans(&self, scans: &[i64]) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let mut left_out = read_left_out(&tx)?;
        for scan in scans {
            let file: Option<i64> = {
                let mut st = tx.prepare_cached("SELECT file_id FROM scans WHERE id = ?1")?;
                st.query_map([scan], |r| r.get(0))?.next().transpose()?
            };
            // Already gone with the scan it is a copy of.
            let Some(file) = file else { continue };
            tx.execute(
                "DELETE FROM scans_fts WHERE rowid IN
                    (SELECT id FROM scans WHERE id = ?1 OR copy_of = ?1)",
                [scan],
            )?;
            tx.execute("DELETE FROM scans WHERE id = ?1", [scan])?;
            let used: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM scans WHERE file_id = ?1)",
                [file],
                |r| r.get(0),
            )?;
            if used {
                continue;
            }
            let out = tx.query_row(
                "SELECT path, size, mtime, content_hash, scan_data_hash FROM files WHERE id = ?1",
                [file],
                |r| {
                    Ok(LeftOut {
                        path: r.get(0)?,
                        size: r.get(1)?,
                        mtime: r.get(2)?,
                        removed: Some(Removed {
                            content: r.get(3)?,
                            scan_data: r.get(4)?,
                        }),
                    })
                },
            )?;
            left_out.retain(|l| l.path != out.path);
            left_out.push(out);
            tx.execute("DELETE FROM files WHERE id = ?1", [file])?;
        }
        write_left_out(&tx, &left_out)?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn a_folder_is_followed_when_it_was_renamed_or_moved_whole() {
        let at = |old, new| folder_after_move(&p("/a/scans"), &p(old), &p(new));
        assert_eq!(
            at("/a/scans/r1/1.fff", "/a/film/r1/1.fff"),
            Some(p("/a/film"))
        );
        assert_eq!(at("/a/scans/1.fff", "/b/scans/1.fff"), Some(p("/b/scans")));
        // One file that went to the desktop does not make the desktop a scan folder.
        assert_eq!(at("/a/scans/1.fff", "/home/desk/1.fff"), None);
        assert_eq!(at("/a/scans/r1/1.fff", "/a/film/r2/1.fff"), None);
    }

    #[test]
    fn files_next_to_a_found_one_are_looked_for_at_the_same_move() {
        let to = |other| same_move(&p("/a/x/r1/1.fff"), &p("/b/r1/1.fff"), &p(other));
        assert_eq!(to("/a/x/r2/7.fff"), Some(p("/b/r2/7.fff")));
        assert_eq!(to("/c/r2/7.fff"), None);
    }

    #[test]
    fn hidden_folders_and_the_trash_are_not_followed() {
        let folders = [p("/s")];
        assert!(followed(&p("/s/r1/a.fff"), &folders));
        assert!(!followed(&p("/s/.Trashes/a.fff"), &folders));
        assert!(!followed(&p("/s/$RECYCLE.BIN/a.fff"), &folders));
        assert!(!followed(&p("/other/a.fff"), &folders));
    }
}
