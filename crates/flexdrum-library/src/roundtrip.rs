//! Round-trip editing (docs/roadmap/round-trip-editing.md): finding the source scan an export
//! names, and remembering what Flexdrum wrote so an update can tell its own file from one
//! retouched in another editor.

use std::path::{Path, PathBuf};

use flexdrum_imaging::roundtrip::{Render, SourceRef, pixel_hash};
use rusqlite::{OptionalExtension, params};

use crate::scans::ScanRow;
use crate::{Library, Result, content_hash, is_scan_file, now};

/// Where an export's source scan is.
#[derive(Clone, Debug, PartialEq)]
pub enum SourceLookup {
    /// A scan in the library (the file may still be offline: see `ScanRow::missing`).
    Found(Box<ScanRow>),
    /// Not in the library, but the file is at the recorded path.
    Unregistered(PathBuf),
    /// Neither: an archive drive that is not mounted, or a moved file.
    Missing,
}

/// What the library knows of an export file it wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportRecord {
    pub path: PathBuf,
    pub scan: Option<i64>,
    /// [`pixel_hash`] of the file as Flexdrum wrote it.
    pub pixel_hash: String,
    /// The export choices as JSON (`roundtrip::Render`).
    pub render: String,
    pub exported: i64,
}

/// Whether an export is still the file Flexdrum wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportState {
    /// The image data is as Flexdrum wrote it (metadata may differ).
    Unchanged,
    /// The image data differs: edited in another program.
    EditedOutside,
    /// The library has no record of writing it (another machine, a reset library).
    Unknown,
    /// The file is not there.
    Missing,
}

/// Whether the file at `path` is the scan an export was made from: the same file, or, when `lib`
/// has that file on record, the same scan data with other settings. An export with no recorded hash
/// has nothing to compare, so any file passes. Reads the whole file.
pub fn is_source(lib: Option<&Library>, src: &SourceRef, path: &Path) -> Result<bool> {
    let Some(want) = &src.hash else {
        return Ok(true);
    };
    let size = std::fs::metadata(path)?.len();
    let now = crate::fixity::hashes(path, size, None)?;
    if now.content == *want {
        return Ok(true);
    }
    let known = lib
        .map(|l| l.scan_data_of_content(want))
        .transpose()?
        .flatten();
    Ok(known.is_some() && known == now.scan_data)
}

impl Library {
    /// The reference to put into an export of `scan`: its id, its file's content hash and path.
    pub fn source_ref(&self, scan: i64) -> Result<Option<SourceRef>> {
        let Some(row) = self.scan(scan)? else {
            return Ok(None);
        };
        let hash: Option<String> = self
            .db()
            .query_row(
                "SELECT content_hash FROM files WHERE id = ?1",
                [row.file_id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(Some(SourceRef {
            scan: Some(scan),
            hash,
            path: row.path,
        }))
    }

    /// Finds the scan an export was made from: by id (when the file's hash or path agrees, since
    /// ids differ between libraries), then by content hash, then by path.
    pub fn find_source(&self, src: &SourceRef) -> Result<SourceLookup> {
        if let Some(id) = src.scan
            && let Some(row) = self.scan(id)?
        {
            let file_hash: Option<String> = self
                .db()
                .query_row(
                    "SELECT content_hash FROM files WHERE id = ?1",
                    [row.file_id],
                    |r| r.get(0),
                )
                .optional()?;
            if (src.hash.is_some() && file_hash == src.hash) || same_path(&row.path, &src.path) {
                return Ok(SourceLookup::Found(Box::new(row)));
            }
        }
        if let Some(h) = &src.hash {
            let id: Option<i64> = self
                .db()
                .query_row(
                    "SELECT s.id FROM scans s JOIN files f ON f.id = s.file_id
                     WHERE f.content_hash = ?1 AND s.copy_of IS NULL
                     ORDER BY f.missing, s.id LIMIT 1",
                    [h],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(row) = id.and_then(|id| self.scan(id).transpose()).transpose()? {
                return Ok(SourceLookup::Found(Box::new(row)));
            }
        }
        let canonical = crate::paths::try_canonical(&src.path).ok();
        for p in std::iter::once(&src.path).chain(canonical.as_ref()) {
            if let Some(row) = self.scan_at(p)? {
                return Ok(SourceLookup::Found(Box::new(row)));
            }
        }
        if src.path.is_file() && is_scan_file(&src.path) {
            return Ok(SourceLookup::Unregistered(src.path.clone()));
        }
        Ok(SourceLookup::Missing)
    }

    /// The hash of the scan data in the file with this content hash, when the library still has
    /// that exact file on record. A file that was replaced or saved since says nothing about it.
    fn scan_data_of_content(&self, content: &str) -> Result<Option<String>> {
        Ok(self
            .db()
            .query_row(
                "SELECT scan_data_hash FROM files
                 WHERE content_hash = ?1 AND scan_data_hash IS NOT NULL LIMIT 1",
                [content],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Records that Flexdrum wrote the export at `path`, with its image data hash and choices.
    pub fn record_export(
        &self,
        path: &Path,
        scan: Option<i64>,
        pixel_hash: &str,
        render: &Render,
    ) -> Result<()> {
        let render = serde_json::to_string(render)
            .map_err(|e| crate::Error::Other(format!("encoding the export choices: {e}")))?;
        let path = crate::paths::canonical(path);
        self.db().execute(
            "INSERT INTO exports(path, scan_id, pixel_hash, render, exported)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(path) DO UPDATE SET scan_id = ?2, pixel_hash = ?3, render = ?4,
                                             exported = ?5",
            params![path.to_string_lossy(), scan, pixel_hash, render, now()],
        )?;
        Ok(())
    }

    pub fn export_record(&self, path: &Path) -> Result<Option<ExportRecord>> {
        let path = crate::paths::canonical(path);
        Ok(self
            .db()
            .query_row(
                "SELECT path, scan_id, pixel_hash, render, exported FROM exports WHERE path = ?1",
                [path.to_string_lossy()],
                record,
            )
            .optional()?)
    }

    /// The exports recorded for a scan, newest first.
    pub fn exports_of(&self, scan: i64) -> Result<Vec<ExportRecord>> {
        let db = self.db();
        let mut st = db.prepare_cached(
            "SELECT path, scan_id, pixel_hash, render, exported FROM exports
             WHERE scan_id = ?1 ORDER BY exported DESC, path",
        )?;
        let rows = st.query_map([scan], record)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Compares the export at `path` with what was recorded when Flexdrum wrote it.
    pub fn export_state(&self, path: &Path) -> Result<ExportState> {
        if !path.is_file() {
            return Ok(ExportState::Missing);
        }
        let Some(rec) = self.export_record(path)? else {
            return Ok(ExportState::Unknown);
        };
        Ok(if pixel_hash(path)? == rec.pixel_hash {
            ExportState::Unchanged
        } else {
            ExportState::EditedOutside
        })
    }
}

/// What an export of the scan file at `path` records as its source: the library's id and hash
/// when the file is in `lib`, else the file's own hash (the whole file is read) and path.
pub fn source_ref_of(lib: Option<&Library>, path: &Path) -> SourceRef {
    let canonical = crate::paths::canonical(path);
    if let Some(l) = lib
        && let Ok(Some(row)) = l.scan_at(&canonical)
        && let Ok(Some(r)) = l.source_ref(row.id)
    {
        return r;
    }
    SourceRef {
        scan: None,
        hash: content_hash(&canonical).ok(),
        path: canonical,
    }
}

fn record(r: &rusqlite::Row<'_>) -> rusqlite::Result<ExportRecord> {
    Ok(ExportRecord {
        path: PathBuf::from(r.get::<_, String>(0)?),
        scan: r.get(1)?,
        pixel_hash: r.get(2)?,
        render: r.get(3)?,
        exported: r.get(4)?,
    })
}

fn same_path(a: &Path, b: &Path) -> bool {
    a == b
        || match (
            crate::paths::try_canonical(a),
            crate::paths::try_canonical(b),
        ) {
            (Ok(x), Ok(y)) => x == y,
            _ => false,
        }
}
