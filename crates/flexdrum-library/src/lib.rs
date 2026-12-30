//! The scan library (docs/roadmap/library-management.md): rolls, scans, their files, thumbnails
//! and edit history in one SQLite database, shared by the app and `flexctl library`.
//!
//! The scan files stay the source of truth for pixels; the library indexes them, keeps each
//! scan's settings history (non-destructive editing: an edit never rewrites the file) and finds
//! moved files again by content hash. The database lives in the config folder
//! (`library.sqlite`, next to `settings.json`); tests and the UI harness point
//! `FLEXDRUM_CONFIG_DIR` at a temp folder.
//!
//! One connection behind a mutex: callers hold it only for short statements, so a long import
//! (hashing, reading tags) runs outside the lock. WAL mode lets the app and `flexctl` share the
//! file.

pub mod cache;
pub mod config;
mod contact_sheet;
pub mod export;
pub mod exposure;
mod fixity;
pub mod fixtures;
mod history;
mod import;
pub mod paths;
pub mod presets;
mod restore;
mod rolls;
mod roundtrip;
mod scan_history;
mod scans;
mod schema;
pub mod settings;
pub mod stats;
mod sync;
pub mod watch;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};

pub use cache::Cache;
pub use config::{ConfigDir, counters_path};
pub use contact_sheet::SheetReport;
pub use fixity::{
    BackupReport, FixityOptions, FixityProblem, FixityReport, FixityStatus, FixitySummary,
};
pub use history::{History, HistoryStep, Snapshot, decode_setting, describe, encode_setting};
pub use import::{
    ImportReport, RelinkReport, ScanInfo, THUMB_SIDE, Thumb, content_hash, is_scan_file, scan_info,
};
pub use restore::Restored;
pub use rolls::{RollMigration, Rolls};
pub use roundtrip::{
    ExportRecord, ExportState, SourceLookup, find_source, same_scan, source_ref_of,
};
pub use scan_history::{HistoryEvent, ScanHistory};
pub use scans::{Filter, Flag, ScanRow, Sort};
pub use schema::SCHEMA_VERSION;
pub use sync::{Located, SyncReport};

/// The database file's name in the config folder.
pub const FILE_NAME: &str = "library.sqlite";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("library database: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Imaging(#[from] flexdrum_imaging::Error),
    #[error(
        "the library was made by a newer Flexdrum (schema {found}, this version knows {known}); \
         it is left untouched"
    )]
    NewerSchema { found: i64, known: i64 },
    /// An export was written but does not read back whole (`flexdrum_imaging::verify`).
    #[error("the written file does not check out: {0}")]
    Check(String),
    /// No backup copy with the recorded content can be read: what is wrong with each one.
    #[error("no good backup copy{}{}", if .0.is_empty() { "" } else { ": " }, .0.join(", "))]
    NoGoodCopy(Vec<String>),
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Where the library is unless told otherwise.
pub fn default_path() -> PathBuf {
    ConfigDir::resolve().library()
}

/// Seconds since 1970.
pub(crate) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

pub struct Library {
    conn: Mutex<Connection>,
    /// Held while folders are read into the library, by an import or the folder watcher.
    reading: Mutex<()>,
    /// Imports that wait for the folder watcher to finish its file.
    imports_waiting: AtomicUsize,
    path: Option<PathBuf>,
}

impl Library {
    /// Opens (creating when needed) the library at `path` and brings its schema up to date. A
    /// database from a newer Flexdrum is refused, never downgraded; an older one is copied to
    /// `<name>.v<N>.bak` before it is migrated.
    pub fn open(path: &Path) -> Result<Library> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path)?;
        Self::setup(conn, Some(path.to_path_buf()))
    }

    /// A library in memory, for tests.
    pub fn open_in_memory() -> Result<Library> {
        Self::setup(Connection::open_in_memory()?, None)
    }

    fn setup(conn: Connection, path: Option<PathBuf>) -> Result<Library> {
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.create_collation("numbered", scans::natural_cmp)?;
        if path.is_some() {
            // Short transactions from the app and flexctl at once; NORMAL is safe with WAL.
            let _: String = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
            conn.pragma_update(None, "synchronous", "NORMAL")?;
        }
        let mut conn = conn;
        schema::migrate(&mut conn, path.as_deref())?;
        Ok(Library {
            conn: Mutex::new(conn),
            reading: Mutex::new(()),
            imports_waiting: AtomicUsize::new(0),
            path,
        })
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub(crate) fn db(&self) -> MutexGuard<'_, Connection> {
        // A panic while holding the lock leaves SQLite consistent (statements are atomic).
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn reading(&self) -> MutexGuard<'_, ()> {
        self.reading.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// [`Library::reading`] for an import: the folder watcher makes way after its current file.
    pub(crate) fn reading_first(&self) -> MutexGuard<'_, ()> {
        self.imports_waiting.fetch_add(1, Ordering::Relaxed);
        let guard = self.reading();
        self.imports_waiting.fetch_sub(1, Ordering::Relaxed);
        guard
    }

    pub(crate) fn import_waits(&self) -> bool {
        self.imports_waiting.load(Ordering::Relaxed) > 0
    }

    pub fn schema_version(&self) -> i64 {
        schema::version(&self.db())
    }

    /// A library-wide value (`meta` table), e.g. the folders imported so far.
    pub fn meta(&self, key: &str) -> Option<String> {
        self.db()
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.db().execute(
            "INSERT INTO meta(key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// Folders imported so far, which relinking searches (and their parents) and the folder
    /// watcher ([`watch`]) follows.
    /// A folder inside another one is not listed: it goes with the outer one.
    pub fn folders(&self) -> Vec<PathBuf> {
        let all = self
            .meta(FOLDERS_KEY)
            .and_then(|s| serde_json::from_str::<Vec<PathBuf>>(&s).ok())
            .unwrap_or_default();
        import::outermost(all)
    }

    pub(crate) fn add_folder(&self, dir: &Path) -> Result<()> {
        let mut all = self.folders();
        if !all.iter().any(|d| dir.starts_with(d)) {
            all.push(dir.to_path_buf());
            self.save_folders(&all)?;
        }
        Ok(())
    }

    /// Stops following an imported folder. Its scans stay in the library.
    pub fn remove_folder(&self, dir: &Path) -> Result<()> {
        let mut all = self.folders();
        all.retain(|d| d != dir);
        self.save_folders(&all)
    }

    pub(crate) fn save_folders(&self, all: &[PathBuf]) -> Result<()> {
        let json = serde_json::to_string(all).map_err(|e| Error::Other(e.to_string()))?;
        self.set_meta(FOLDERS_KEY, &json)
    }

    /// (rolls, scans including virtual copies, scans whose file is missing).
    pub fn counts(&self) -> Result<(i64, i64, i64)> {
        let db = self.db();
        let rolls = db.query_row("SELECT count(*) FROM rolls", [], |r| r.get(0))?;
        let scans = db.query_row("SELECT count(*) FROM scans", [], |r| r.get(0))?;
        let missing = db.query_row(
            "SELECT count(*) FROM scans JOIN files ON files.id = scans.file_id
             WHERE files.missing = 1",
            [],
            |r| r.get(0),
        )?;
        Ok((rolls, scans, missing))
    }

    /// The id of the scan added last, 0 for an empty library. Ids rise with each scan.
    pub fn newest_scan(&self) -> Result<i64> {
        Ok(self
            .db()
            .query_row("SELECT COALESCE(max(id), 0) FROM scans", [], |r| r.get(0))?)
    }
}

const FOLDERS_KEY: &str = "folders";

#[cfg(test)]
pub(crate) mod test_util {
    use std::path::PathBuf;

    /// A fresh empty folder under the system temp folder.
    pub fn temp_dir(tag: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "flexdrum-library-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
}
