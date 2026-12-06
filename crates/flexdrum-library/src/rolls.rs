//! Rolls in the library, the move from the config folder's `Rolls/<id>.json` files, and
//! [`Rolls`], which the app's Roll section talks to: the library when it opened, the JSON files
//! as a fallback when it did not.

use std::path::Path;
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use flexdrum_imaging::catalog::{Roll, RollStore, StoredRoll};
use rusqlite::{OptionalExtension, params};

use crate::{Error, Library, Result, now};

/// Set once the JSON rolls were copied in (seconds); later JSON writes (a session that ran on
/// the fallback) are picked up on the next start.
const MIGRATED_KEY: &str = "rolls_json_migrated";

/// What [`Library::migrate_roll_files`] did.
#[derive(Debug, Default, PartialEq)]
pub struct RollMigration {
    /// Rolls added or updated from JSON files.
    pub imported: usize,
    /// Files already in the library (unchanged since the last migration).
    pub unchanged: usize,
    /// Files that could not be read, with why.
    pub failed: Vec<String>,
}

fn row_to_stored(json: String, next_frame: String) -> Option<StoredRoll> {
    let roll: Roll = serde_json::from_str(&json).ok()?;
    Some(StoredRoll { roll, next_frame })
}

impl Library {
    /// Every roll, newest id first (ids grow with time), like `RollStore::list`.
    pub fn rolls(&self) -> Result<Vec<StoredRoll>> {
        let db = self.db();
        let mut st = db.prepare_cached("SELECT json, next_frame FROM rolls ORDER BY id DESC")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (json, next) = row?;
            if let Some(r) = row_to_stored(json, next) {
                out.push(r);
            }
        }
        Ok(out)
    }

    pub fn roll(&self, id: &str) -> Result<Option<StoredRoll>> {
        let db = self.db();
        let row = db
            .query_row(
                "SELECT json, next_frame FROM rolls WHERE id = ?1",
                [id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?;
        Ok(row.and_then(|(j, n)| row_to_stored(j, n)))
    }

    /// Adds or replaces a roll, and refreshes the search words of its scans.
    pub fn save_roll(&self, r: &StoredRoll) -> Result<()> {
        if r.roll.id.is_empty() {
            return Err(Error::Other("a roll needs an id".into()));
        }
        let json = serde_json::to_string(&r.roll).map_err(|e| Error::Other(e.to_string()))?;
        let t = now();
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute(
            "INSERT INTO rolls(id, label, stock, camera, lens, shot_from, next_frame, json,
                               created, modified)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)
             ON CONFLICT(id) DO UPDATE SET label = excluded.label, stock = excluded.stock,
                camera = excluded.camera, lens = excluded.lens, shot_from = excluded.shot_from,
                next_frame = excluded.next_frame, json = excluded.json,
                modified = excluded.modified",
            params![
                r.roll.id,
                r.roll.label,
                r.roll.stock,
                r.roll.camera,
                r.roll.lens,
                r.roll.shot_from,
                r.next_frame,
                json,
                t
            ],
        )?;
        let ids: Vec<i64> = {
            let mut st = tx.prepare("SELECT id FROM scans WHERE roll_id = ?1")?;
            st.query_map([&r.roll.id], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        for id in ids {
            crate::scans::refresh_search(&tx, id)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Removes a roll; its scans stay, without a roll.
    pub fn delete_roll(&self, id: &str) -> Result<()> {
        self.db().execute("DELETE FROM rolls WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Copies the rolls kept as JSON files in `dir` (the config folder's `Rolls`) into the
    /// library: all of them the first time, later only files written since (by a session that
    /// ran without the library). The files are left as they are.
    pub fn migrate_roll_files(&self, dir: &Path) -> Result<RollMigration> {
        let since = self.meta(MIGRATED_KEY).and_then(|s| s.parse::<i64>().ok());
        let mut report = RollMigration::default();
        let started = now();
        let entries = match std::fs::read_dir(dir) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.set_meta(MIGRATED_KEY, &started.to_string())?;
                return Ok(report);
            }
            Err(e) => return Err(e.into()),
        };
        for e in entries.flatten() {
            let path = e.path();
            if path.extension().is_none_or(|x| x != "json") {
                continue;
            }
            let mtime = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs() as i64);
            let parsed = std::fs::read(&path)
                .map_err(|e| e.to_string())
                .and_then(|b| serde_json::from_slice::<StoredRoll>(&b).map_err(|e| e.to_string()));
            let stored = match parsed {
                Ok(s) if !s.roll.id.is_empty() => s,
                Ok(_) => {
                    report
                        .failed
                        .push(format!("{}: no roll id", path.display()));
                    continue;
                }
                Err(err) => {
                    report.failed.push(format!("{}: {err}", path.display()));
                    continue;
                }
            };
            let known = self.roll(&stored.roll.id)?.is_some();
            // Before the first migration every file counts; after it, a file the fallback
            // wrote since (at or after the migration's second) replaces the library's copy.
            let newer = since.is_none_or(|t| mtime >= t);
            if known && !newer {
                report.unchanged += 1;
                continue;
            }
            self.save_roll(&stored)?;
            report.imported += 1;
        }
        self.set_meta(MIGRATED_KEY, &started.to_string())?;
        Ok(report)
    }
}

/// Where the app keeps rolls: the library, or the JSON files when the library could not be
/// opened. Same operations as `catalog::RollStore`.
#[derive(Clone)]
pub enum Rolls {
    Library(Arc<Library>),
    Files(RollStore),
}

impl Rolls {
    pub fn list(&self) -> Vec<StoredRoll> {
        match self {
            Rolls::Library(l) => l.rolls().unwrap_or_else(|e| {
                log::warn!("listing rolls: {e}");
                Vec::new()
            }),
            Rolls::Files(s) => s.list(),
        }
    }

    pub fn load(&self, id: &str) -> Option<StoredRoll> {
        match self {
            Rolls::Library(l) => l.roll(id).ok().flatten(),
            Rolls::Files(s) => s.load(id),
        }
    }

    pub fn save(&self, r: &StoredRoll) -> Result<()> {
        match self {
            Rolls::Library(l) => l.save_roll(r),
            Rolls::Files(s) => Ok(s.save(r)?),
        }
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        match self {
            Rolls::Library(l) => l.delete_roll(id),
            Rolls::Files(s) => Ok(s.delete(id)?),
        }
    }

    /// Distinct values earlier rolls used for a field (cameras, lenses), most recent first.
    pub fn suggestions(&self, field: impl Fn(&Roll) -> Option<&String>) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for r in self.list() {
            if let Some(v) = field(&r.roll).map(|v| v.trim()).filter(|v| !v.is_empty())
                && !out.iter().any(|o| o.eq_ignore_ascii_case(v))
            {
                out.push(v.to_string());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::temp_dir;

    fn stored(id: &str, label: &str) -> StoredRoll {
        let mut roll = Roll::new(label);
        roll.id = id.into();
        roll.stock = Some("Portra 400".into());
        StoredRoll {
            roll,
            next_frame: "3".into(),
        }
    }

    #[test]
    fn rolls_round_trip_newest_first() {
        let lib = Library::open_in_memory().unwrap();
        lib.save_roll(&stored("R00000001", "old")).unwrap();
        lib.save_roll(&stored("R00000002", "new")).unwrap();
        let all = lib.rolls().unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].roll.label, "new");
        assert_eq!(all[0].next_frame, "3");
        let mut r = all[1].clone();
        r.roll.camera = Some("Nikon F3".into());
        lib.save_roll(&r).unwrap();
        assert_eq!(
            lib.roll("R00000001")
                .unwrap()
                .unwrap()
                .roll
                .camera
                .as_deref(),
            Some("Nikon F3")
        );
        lib.delete_roll("R00000001").unwrap();
        assert!(lib.roll("R00000001").unwrap().is_none());
    }

    #[test]
    fn json_rolls_move_in_once_and_the_files_stay() {
        let dir = temp_dir("rolls");
        let store = RollStore::new(dir.join("Rolls"));
        store.save(&stored("R0000000A", "2026-041")).unwrap();
        store.save(&stored("R0000000B", "2026-042")).unwrap();
        std::fs::write(dir.join("Rolls").join("broken.json"), b"{not json").unwrap();
        let lib = Library::open(&dir.join(crate::FILE_NAME)).unwrap();
        let rep = lib.migrate_roll_files(&dir.join("Rolls")).unwrap();
        assert_eq!(rep.imported, 2);
        assert_eq!(rep.failed.len(), 1);
        assert_eq!(lib.rolls().unwrap().len(), 2);
        // The user's files are untouched.
        assert_eq!(store.list().len(), 2);
        // A library edit is not overwritten by the old file on the next start.
        let mut r = lib.roll("R0000000A").unwrap().unwrap();
        r.roll.label = "renamed".into();
        lib.save_roll(&r).unwrap();
        // Make the files older than the migration.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        lib.set_meta(MIGRATED_KEY, &now().to_string()).unwrap();
        let again = lib.migrate_roll_files(&dir.join("Rolls")).unwrap();
        assert_eq!(again.imported, 0);
        assert_eq!(again.unchanged, 2);
        assert_eq!(
            lib.roll("R0000000A").unwrap().unwrap().roll.label,
            "renamed"
        );
        // A roll the fallback wrote later comes in.
        store.save(&stored("R0000000C", "2026-043")).unwrap();
        let later = lib.migrate_roll_files(&dir.join("Rolls")).unwrap();
        assert_eq!(later.imported, 1);
        assert_eq!(lib.rolls().unwrap().len(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_fallback_reads_and_writes_json_files() {
        let dir = temp_dir("fallback");
        let rolls = Rolls::Files(RollStore::new(dir.join("Rolls")));
        rolls.save(&stored("R00000001", "a")).unwrap();
        assert_eq!(rolls.list().len(), 1);
        assert_eq!(rolls.suggestions(|r| r.stock.as_ref()), vec!["Portra 400"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
