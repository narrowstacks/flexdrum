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
}
