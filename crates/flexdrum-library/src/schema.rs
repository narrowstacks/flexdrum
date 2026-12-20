//! Schema versions and migrations. The version is SQLite's `user_version`; migration N takes a
//! database from version N-1 to N in one transaction. Never edit a released migration: add one.

use std::path::Path;

use rusqlite::Connection;

use crate::{Error, Result};

/// Migration `i` brings the schema to version `i + 1`.
const MIGRATIONS: &[&str] = &[
    // 1: rolls, files, scans (and virtual copies), search, thumbnails, edit history, snapshots.
    r#"
    CREATE TABLE meta (
        key   TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );

    -- A roll of film (catalog::Roll as JSON) and the frame number its next scan gets.
    CREATE TABLE rolls (
        id         TEXT PRIMARY KEY,
        label      TEXT NOT NULL DEFAULT '',
        stock      TEXT,
        camera     TEXT,
        lens       TEXT,
        shot_from  TEXT,
        next_frame TEXT NOT NULL DEFAULT '1',
        json       TEXT NOT NULL,
        created    INTEGER NOT NULL,
        modified   INTEGER NOT NULL
    );

    -- A file on disk. content_hash (SHA-256 of the whole file) finds it again after a move.
    CREATE TABLE files (
        id           INTEGER PRIMARY KEY,
        path         TEXT NOT NULL UNIQUE,
        size         INTEGER NOT NULL,
        mtime        INTEGER NOT NULL,
        content_hash TEXT NOT NULL,
        kind         TEXT NOT NULL,           -- '3f' or 'tiff'
        missing      INTEGER NOT NULL DEFAULT 0,
        last_seen    INTEGER NOT NULL
    );
    CREATE INDEX files_hash ON files(content_hash);
    CREATE INDEX files_size ON files(size);
    CREATE INDEX files_missing ON files(missing) WHERE missing = 1;

    -- A scan: one file's pixels with one line of edits. A virtual copy (copy_of set) shares
    -- the file and has its own settings and history.
    CREATE TABLE scans (
        id          INTEGER PRIMARY KEY,
        file_id     INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
        copy_of     INTEGER REFERENCES scans(id) ON DELETE CASCADE,
        copy_name   TEXT,
        name        TEXT NOT NULL,
        roll_id     TEXT REFERENCES rolls(id) ON DELETE SET NULL,
        frame_no    TEXT,
        frame_sort  INTEGER,
        stock       TEXT,
        camera      TEXT,
        caption     TEXT,
        film        TEXT NOT NULL,
        engine      TEXT NOT NULL,
        width       INTEGER NOT NULL,
        height      INTEGER NOT NULL,
        dpi         REAL NOT NULL,
        rating      INTEGER,
        captured    TEXT,                     -- when shot, YYYY-MM-DD[...]
        scanned     INTEGER,                  -- when the file was written (seconds)
        imported    INTEGER NOT NULL,
        modified    INTEGER NOT NULL,
        setting     BLOB,                     -- current settings (binary plist), NULL = the file's
        history_seq INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX scans_file ON scans(file_id);
    CREATE INDEX scans_roll ON scans(roll_id, frame_sort, frame_no);
    CREATE INDEX scans_stock ON scans(stock);
    CREATE INDEX scans_film ON scans(film);
    CREATE INDEX scans_captured ON scans(captured);
    CREATE INDEX scans_scanned ON scans(scanned);
    CREATE INDEX scans_rating ON scans(rating);
    CREATE INDEX scans_copy ON scans(copy_of);

    -- Words to search: name, roll, stock, camera, lens, caption, notes, keywords.
    CREATE VIRTUAL TABLE scans_fts USING fts5(text, tokenize = 'unicode61 remove_diacritics 2');

    -- Thumbnails (JPEG) of scans; a virtual copy has its own once edited.
    CREATE TABLE previews (
        scan_id INTEGER NOT NULL REFERENCES scans(id) ON DELETE CASCADE,
        kind    TEXT NOT NULL,                -- 'thumb'
        width   INTEGER NOT NULL,
        height  INTEGER NOT NULL,
        data    BLOB NOT NULL,
        created INTEGER NOT NULL,
        PRIMARY KEY (scan_id, kind)
    );

    -- Edit history: every committed settings state of a scan, in order. scans.history_seq is
    -- the current one; steps after it are redo steps until the next edit replaces them.
    CREATE TABLE history (
        scan_id INTEGER NOT NULL REFERENCES scans(id) ON DELETE CASCADE,
        seq     INTEGER NOT NULL,
        label   TEXT NOT NULL,
        setting BLOB NOT NULL,
        created INTEGER NOT NULL,
        PRIMARY KEY (scan_id, seq)
    ) WITHOUT ROWID;

    -- Named states the user pinned ("Print version").
    CREATE TABLE snapshots (
        id      INTEGER PRIMARY KEY,
        scan_id INTEGER NOT NULL REFERENCES scans(id) ON DELETE CASCADE,
        name    TEXT NOT NULL,
        setting BLOB NOT NULL,
        created INTEGER NOT NULL,
        UNIQUE (scan_id, name)
    );
    "#,
    // 2: archive fixity. When a file's content was last checked (or written by Flexdrum), what
    // the check found, a hash of the image data alone, and the copies found in backup folders.
    r#"
    ALTER TABLE files ADD COLUMN verified_at INTEGER;   -- NULL = never checked
    ALTER TABLE files ADD COLUMN fixity TEXT;           -- 'ok', 'damaged', 'metadata', 'changed'
    ALTER TABLE files ADD COLUMN pixel_hash TEXT;       -- SHA-256 over the image strips

    -- Files found under the backup folders, hashed; a copy whose hash equals a library file's
    -- content_hash is a verified copy of it.
    CREATE TABLE backup_files (
        path  TEXT PRIMARY KEY,
        size  INTEGER NOT NULL,
        mtime INTEGER NOT NULL,
        hash  TEXT NOT NULL
    );
    CREATE INDEX backup_files_hash ON backup_files(hash);
    "#,
    // 3: round-trip editing. The exports Flexdrum wrote (or updated) and a hash of each file's
    // image data when it did, so "Update export" can tell an outside retouch from a metadata edit.
    r#"
    CREATE TABLE exports (
        path       TEXT PRIMARY KEY,
        scan_id    INTEGER REFERENCES scans(id) ON DELETE SET NULL,
        pixel_hash TEXT NOT NULL,             -- roundtrip::pixel_hash of the file as written
        render     TEXT NOT NULL DEFAULT '',  -- the export choices (JSON)
        exported   INTEGER NOT NULL
    );
    CREATE INDEX exports_scan ON exports(scan_id);
    "#,
    // 4: files.pixel_hash held the scan data hash (fixity's digest over IFD0's strip digests),
    // not the round-trip pixel hash that exports.pixel_hash holds. Renamed; the values stay.
    r#"
    ALTER TABLE files RENAME COLUMN pixel_hash TO scan_data_hash;
    "#,
    // 5: Windows paths were stored verbatim (`\\?\C:\...`, `\\?\UNC\server\...`); they are
    // plain now (paths::canonical, #448). Rewrite the stored ones so lookups still find them.
    // A row whose plain path is already taken keeps its old path (OR IGNORE). Paths in JSON
    // (the folder lists) have their backslashes escaped.
    r#"
    UPDATE OR IGNORE files SET path = '\\' || substr(path, 9) WHERE path LIKE '\\?\UNC\%';
    UPDATE OR IGNORE files SET path = substr(path, 5) WHERE path LIKE '\\?\_:\%';
    UPDATE OR IGNORE backup_files SET path = '\\' || substr(path, 9)
        WHERE path LIKE '\\?\UNC\%';
    UPDATE OR IGNORE backup_files SET path = substr(path, 5) WHERE path LIKE '\\?\_:\%';
    UPDATE OR IGNORE exports SET path = '\\' || substr(path, 9) WHERE path LIKE '\\?\UNC\%';
    UPDATE OR IGNORE exports SET path = substr(path, 5) WHERE path LIKE '\\?\_:\%';
    UPDATE meta SET value = replace(replace(value, '"\\\\?\\UNC\\', '"\\\\'), '"\\\\?\\', '"')
        WHERE key IN ('folders', 'backup_folders');
    "#,
    // 6: pick and reject flags, apart from the rating (#757). 0 none, 1 picked, -1 rejected.
    r#"
    ALTER TABLE scans ADD COLUMN flag INTEGER NOT NULL DEFAULT 0;
    "#,
];

/// The schema version this build writes.
pub const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

pub(crate) fn version(conn: &Connection) -> i64 {
    conn.query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap_or(0)
}

/// Applies the pending migrations. `path` is the database file, for the backup made before an
/// existing library is migrated.
pub(crate) fn migrate(conn: &mut Connection, path: Option<&Path>) -> Result<()> {
    let found = version(conn);
    if found > SCHEMA_VERSION {
        return Err(Error::NewerSchema {
            found,
            known: SCHEMA_VERSION,
        });
    }
    if found == SCHEMA_VERSION {
        return Ok(());
    }
    if found > 0
        && let Some(p) = path
    {
        let backup = p.with_extension(format!("v{found}.bak"));
        if !backup.exists() {
            conn.execute("VACUUM INTO ?1", [backup.to_string_lossy()])?;
            log::info!("library backed up to {} before migrating", backup.display());
        }
    }
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(found as usize) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", i as i64 + 1)?;
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_an_empty_database_to_the_current_version() {
        let mut c = Connection::open_in_memory().unwrap();
        migrate(&mut c, None).unwrap();
        assert_eq!(version(&c), SCHEMA_VERSION);
        // Running again changes nothing.
        migrate(&mut c, None).unwrap();
        assert_eq!(version(&c), SCHEMA_VERSION);
        let tables: i64 = c
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table'
                 AND name IN ('rolls','files','scans','history','snapshots','previews','meta')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tables, 7);
    }

    #[test]
    fn a_newer_schema_is_refused_and_left_alone() {
        let mut c = Connection::open_in_memory().unwrap();
        c.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
            .unwrap();
        let e = migrate(&mut c, None).unwrap_err();
        assert!(matches!(e, Error::NewerSchema { .. }), "{e}");
        assert_eq!(version(&c), SCHEMA_VERSION + 1);
    }

    #[test]
    fn every_migration_applies_in_turn_from_each_older_version() {
        // Stepping from each version to the next is the same as migrating at once.
        for start in 0..SCHEMA_VERSION {
            let mut c = Connection::open_in_memory().unwrap();
            for (i, sql) in MIGRATIONS.iter().enumerate().take(start as usize) {
                c.execute_batch(sql).unwrap();
                c.pragma_update(None, "user_version", i as i64 + 1).unwrap();
            }
            migrate(&mut c, None).unwrap();
            assert_eq!(version(&c), SCHEMA_VERSION);
        }
    }

    #[test]
    fn a_version_1_library_upgrades_with_its_rows_and_a_backup() {
        let dir = crate::test_util::temp_dir("schema-v1");
        let path = dir.join("library.sqlite");
        {
            let c = Connection::open(&path).unwrap();
            c.execute_batch(MIGRATIONS[0]).unwrap();
            c.pragma_update(None, "user_version", 1).unwrap();
            c.execute(
                "INSERT INTO files(path, size, mtime, content_hash, kind, missing, last_seen)
                 VALUES ('/scans/a.fff', 10, 20, 'abc', '3f', 0, 30)",
                [],
            )
            .unwrap();
        }
        let lib = crate::Library::open(&path).unwrap();
        assert_eq!(lib.schema_version(), SCHEMA_VERSION);
        assert!(dir.join("library.v1.bak").exists());
        let db = lib.db();
        let (hash, verified, fixity, pixel): (String, Option<i64>, Option<String>, Option<String>) =
            db.query_row(
                "SELECT content_hash, verified_at, fixity, scan_data_hash FROM files",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        // The row is kept; it has never been verified.
        assert_eq!(
            (hash.as_str(), verified, fixity, pixel),
            ("abc", None, None, None)
        );
        let n: i64 = db
            .query_row("SELECT count(*) FROM backup_files", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn a_version_3_library_keeps_its_scan_data_and_export_hashes() {
        let mut c = Connection::open_in_memory().unwrap();
        for (i, sql) in MIGRATIONS.iter().enumerate().take(3) {
            c.execute_batch(sql).unwrap();
            c.pragma_update(None, "user_version", i as i64 + 1).unwrap();
        }
        c.execute_batch(
            "INSERT INTO files(path, size, mtime, content_hash, kind, missing, last_seen,
                pixel_hash) VALUES ('/scans/a.fff', 10, 20, 'abc', '3f', 0, 30, 'strips');
             INSERT INTO exports(path, pixel_hash, exported) VALUES ('/out/a.tif', 'pixels', 40);",
        )
        .unwrap();
        migrate(&mut c, None).unwrap();
        let scan_data: String = c
            .query_row("SELECT scan_data_hash FROM files", [], |r| r.get(0))
            .unwrap();
        let export: String = c
            .query_row("SELECT pixel_hash FROM exports", [], |r| r.get(0))
            .unwrap();
        assert_eq!((scan_data.as_str(), export.as_str()), ("strips", "pixels"));
    }

    #[test]
    fn a_version_4_library_gets_plain_windows_paths() {
        let mut c = Connection::open_in_memory().unwrap();
        for (i, sql) in MIGRATIONS.iter().enumerate().take(4) {
            c.execute_batch(sql).unwrap();
            c.pragma_update(None, "user_version", i as i64 + 1).unwrap();
        }
        c.execute_batch(
            r#"INSERT INTO files(path, size, mtime, content_hash, kind, missing, last_seen)
                VALUES ('\\?\C:\scans\a.fff', 1, 2, 'a', '3f', 0, 3),
                       ('\\?\UNC\nas\share\b.fff', 1, 2, 'b', '3f', 0, 3),
                       ('/scans/c.fff', 1, 2, 'c', '3f', 0, 3);
             INSERT INTO exports(path, pixel_hash, exported) VALUES ('\\?\D:\out\a.tif', 'p', 4);
             INSERT INTO backup_files(path, size, mtime, hash) VALUES ('\\?\E:\bk\a.fff', 1, 2, 'a');
             INSERT INTO meta(key, value) VALUES
                ('folders', '["\\\\?\\C:\\scans","\\\\?\\UNC\\nas\\share","/scans"]'),
                ('backup_folders', '["\\\\?\\E:\\bk"]');"#,
        )
        .unwrap();
        migrate(&mut c, None).unwrap();
        let col = |sql: &str| -> Vec<String> {
            let mut st = c.prepare(sql).unwrap();
            st.query_map([], |r| r.get(0))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };
        assert_eq!(
            col("SELECT path FROM files ORDER BY id"),
            [r"C:\scans\a.fff", r"\\nas\share\b.fff", "/scans/c.fff"]
        );
        assert_eq!(col("SELECT path FROM exports"), [r"D:\out\a.tif"]);
        assert_eq!(col("SELECT path FROM backup_files"), [r"E:\bk\a.fff"]);
        let folders: Vec<std::path::PathBuf> =
            serde_json::from_str(&col("SELECT value FROM meta WHERE key = 'folders'")[0]).unwrap();
        assert_eq!(
            folders,
            [r"C:\scans", r"\\nas\share", "/scans"].map(std::path::PathBuf::from)
        );
        let backups: Vec<std::path::PathBuf> =
            serde_json::from_str(&col("SELECT value FROM meta WHERE key = 'backup_folders'")[0])
                .unwrap();
        assert_eq!(backups, [std::path::PathBuf::from(r"E:\bk")]);
    }
}
